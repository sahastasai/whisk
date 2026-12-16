use fluido_regularization::{expected_split_errors_dot, regularize_dot, ExpectedSplitError, MEASURED_SPLIT_BIAS};

async fn plan(dot: &str) -> Result<String, String> {
    regularize_dot(dot)
}

#[psync::graph(explain)]
pub async fn compare_plans(joint: &str, merged: &str) -> Result<(String, String), String> {
    let joint = plan(joint).await?;
    let merged = plan(merged).await?;
    Ok((joint, merged))
}

async fn sample_batch(dot: &str, seed: u64) -> Result<Vec<ExpectedSplitError>, String> {
    expected_split_errors_dot(dot, &MEASURED_SPLIT_BIAS, 2048, 0.01, seed)
}

#[psync::graph(explain)]
pub async fn independent_sample_batches(dot: &str, first_seed: u64, second_seed: u64)
    -> Result<(Vec<ExpectedSplitError>, Vec<ExpectedSplitError>), String>
{
    let first = sample_batch(dot, first_seed).await?;
    let second = sample_batch(dot, second_seed).await?;
    Ok((first, second))
}
